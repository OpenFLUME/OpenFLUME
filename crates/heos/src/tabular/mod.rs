//! Tabular real-fluid backend: lazily built, saturation-aware bicubic
//! tables over HEOS, in the spirit of CoolProp's `BICUBIC&HEOS`.
//!
//! The full design (grid, coordinates, accuracy and fallback rules, measured
//! numbers) is in `README.md` next to this file and in
//! `docs/dev/tabular-backend.md`.  In brief:
//!
//! - **Strips in pressure.**  Vapour below the triple point; liquid and
//!   vapour either side of the dome up to `p_s = 0.95·p_sat,max`; a
//!   near-critical strip up to `p_c2 = 1.05·p_c` whose fixed enthalpy band
//!   around the critical point falls back to HEOS; a refined strip up to
//!   `p_c3 = 6·p_c` where that band is tabulated on a fine grid; and the
//!   supercritical strip up to `p_max`, cut at melting-line segment ends.
//! - **Regions in enthalpy.**  Each strip holds two or three 2-D regions
//!   (`region.rs`) whose enthalpy bounds are the bubble / dew lines,
//!   isotherms (`T_lower(p)` = melting or minimum temperature, `T_max`,
//!   `3·T_lower(p)`) or the band edges, so no bicubic cell ever straddles
//!   the dome.
//! - **Saturation.**  A 1-D Hermite curve in `ln p` carries every
//!   saturated quantity HEOS reports after a PQ flash; two-phase states are
//!   mixed from it exactly as HEOS mixes its SatL / SatV states.
//! - **Fallback.**  Anything the tables do not cover (outside the strips or
//!   isotherms, the critical band, cells with a failed node, input pairs
//!   other than HmassP / HmolarP / PT / PQ / QT / PUmass / PUmolar, (p, T)
//!   within 4e-6 (in ln p) of the saturation curve) is answered by
//!   a fresh [`HeosState`](crate::HeosState) and counted
//!   ([`TabularStats`]); a cell-centre check against HEOS rejects cells
//!   the node data cannot represent.
//! - **Lazy, deterministic, thread-safe.**  Nothing is embedded in the
//!   binary.  Tables are built per fluid on first use, in 16 × 16-cell
//!   tiles behind `OnceLock`s, so a solve only pays for the states it
//!   visits.  Every node value is a pure function of its grid indices
//!   (fresh HEOS states per node), so results do not depend on build order
//!   or threads.

mod hermite;
mod line;
mod region;
mod sample;
mod state;

pub use state::TabularState;

use crate::core::Phase;
use crate::error::{HeosError, Result, saturation_err, value_err};
use crate::fluid::Fluid;
use crate::math;
use hermite::Axis;
use line::{Line, LineKind};
use region::{Bound, Interp, Region};
use sample::{NSAT, P_RHO, P_T, S_HL, S_HV, S_RL, S_RV, S_TL, S_TV};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// HEOS's quality window for a two-phase verdict in its (p, h) / (p, u)
/// phase determination (`p_phase_determination`: liquid below −1e-9, gas
/// above 1 + 1e-9).  Mirrored so the tabular verdict differs from HEOS's
/// only by the saturation curve's interpolation error.
const Q_WINDOW: f64 = 1e-9;

/// HEOS rejects (p, T) inputs with `|p_sat(T)/p − 1| < 1e-6` as "on the
/// saturation curve".  The tables hand every PT input within 4e-6 (in
/// `ln p`) of the interpolated curve to HEOS, so that HEOS, not the
/// table, makes that call (and raises its error) — 4× HEOS's band covers
/// the curve's own interpolation error with a wide margin.
const PT_SAT_BAND: f64 = 4e-6;

/// For pseudo-pure fluids HEOS classifies (p, T) with its p_l / p_v
/// ancillaries within ±2 % of the saturation pressure, then a separate
/// saturation solve, neither of which is the PQ-flash bubble/dew curve the
/// table stores.  PT inputs within 3 % (in `ln p`) of either curve are
/// therefore left to HEOS.
const PSEUDO_PT_BAND: f64 = 0.03;

/// For pseudo-pure fluids HEOS classifies (p, h) and (p, u) states first
/// with its h / h_lv ancillaries (± their stated maximum error) and only
/// then with the PQ-flash saturation states the table stores, so its
/// verdict can differ from the stored bubble/dew enthalpies by up to ~1e-3
/// latent heats (measured for Air: 9.1e-4).  States within 1 % of a latent
/// heat of either line are left to HEOS.
const PSEUDO_PH_BAND: f64 = 0.01;

/// The vapour region below the triple point starts 1 mK above
/// `max(T_min, T_triple)`: HEOS refuses (p < p_triple, T ≤ that limit), so
/// the bounding isotherm must be strictly above it.
const SUBTRIPLE_T_OFFSET: f64 = 1e-3;

/// Grid and band parameters of the tables.  [`TabularConfig::default`] is
/// the resolution whose accuracy is reported in `docs/dev/tabular-backend.md`.
#[derive(Debug, Clone, PartialEq)]
pub struct TabularConfig {
    /// Column spacing in `ln p` of the 2-D tables at and above the triple
    /// point.
    pub dlnp: f64,
    /// Column spacing in `ln p` below the triple point (nearly ideal gas).
    pub dlnp_subtriple: f64,
    /// Saturation-curve knots per 2-D column (the dome boundary needs a
    /// finer curve than the bulk: its curvature in `ln p` grows towards the
    /// critical point).
    pub sat_refine: usize,
    /// Knot clustering of the saturation strip's pressure axis (negative:
    /// dense towards `p_s`, where the dome's curvature in `ln p` grows).
    pub stretch_sat_axis: f64,
    /// Knot clustering of the refined near-critical strip's pressure axis
    /// (positive: dense towards `p_c2`).
    pub stretch_refine_axis: f64,
    /// Minimum nodes across the liquid region (`T_lower(p)` … bubble line).
    pub ny_liquid: usize,
    /// Minimum nodes across the vapour region (dew line … `T_max`).
    pub ny_vapour: usize,
    /// Minimum nodes across each near-critical region (outside the band).
    pub ny_near_critical: usize,
    /// Minimum nodes across each of the two supercritical regions
    /// (`T_lower(p)` … `r·T_lower(p)` … `T_max`).
    pub ny_supercritical: usize,
    /// Cell-centre check tolerance (relative) for T, ρ, cp: a cell whose
    /// interpolant deviates from HEOS by more at its centre is rejected
    /// (states in it go to HEOS).  Half the 1e-6 accuracy target, because
    /// the largest error of a cell is not always at its centre.
    /// `f64::INFINITY` disables the check.
    pub verify_tol: f64,
    /// The same for μ and k (deviating transport is evaluated directly).
    /// A tenth of the 1e-5 target: transport models have cusps (e.g. the
    /// Olchowy–Sengers enhancement switching off) whose error peaks
    /// wherever in the cell the cusp lies, and is only partly visible at
    /// the centre.
    pub verify_tol_transport: f64,
    /// Largest pressure ratio of one supercritical piece.
    pub supercritical_ratio: f64,
    /// Target mean node spacing in ln T across a region (sets the node
    /// count of wide-range regions; the `ny_*` values are minima).
    pub dlnt: f64,
    /// Upper limit of the nodes across any region.
    pub ny_max: usize,
    /// `r` of the supercritical split isotherm `T = r·T_lower(p)`.
    pub supercritical_split: f64,
    /// Enthalpy-node clustering of the liquid-side regions, as a multiple
    /// of `ln(T_hi/T_lo)` of the region (see `hermite::Stretch`: with
    /// `h` roughly linear in T, a stretch of exactly `ln(T_hi/T_lo)` makes
    /// the nodes uniform in `ln T`, i.e. proportionally dense at the cold
    /// end, where liquid properties vary fastest).
    pub stretch_liquid: f64,
    /// Two-sided clustering of the liquid-side regions (dense at both the
    /// cold end and the bubble line / band edge).
    pub two_sided_liquid: f64,
    /// The same for the vapour-side regions.
    pub stretch_vapour: f64,
    /// The same for the supercritical region.
    pub stretch_supercritical: f64,
    /// `ε_s`: the saturation tables stop at `(1 − ε_s)·p_sat,max`.
    pub sat_band: f64,
    /// `ε_c`: the near-critical strip ends at `(1 + ε_c)·p_c`.
    pub crit_band: f64,
    /// `p_c3 / p_c`: upper end of the refined near-critical strip (the
    /// band enthalpies are tabulated finely between `p_c2` and `p_c3`).
    pub p_refine: f64,
    /// Column spacing in `ln p` of the refined near-critical strip.
    pub dlnp_refine: f64,
    /// Nodes across the band in the refined near-critical strip.
    pub ny_refine: usize,
    /// Width of the critical enthalpy band beyond the dome at `p_s`, as a
    /// fraction of the latent heat there.
    pub band_margin: f64,
    /// Decades of pressure tabulated below the triple point (0: none).
    pub subtriple_decades: f64,
}

impl Default for TabularConfig {
    fn default() -> Self {
        TabularConfig {
            dlnp: 0.02,
            dlnp_subtriple: 0.05,
            sat_refine: 4,
            stretch_sat_axis: -2.5,
            stretch_refine_axis: 2.5,
            ny_liquid: 64,
            ny_vapour: 128,
            ny_near_critical: 64,
            ny_supercritical: 96,
            supercritical_split: 3.0,
            supercritical_ratio: 10.0,
            verify_tol: 5e-7,
            verify_tol_transport: 1e-6,
            dlnt: 0.02,
            ny_max: 512,
            stretch_liquid: 1.0,
            two_sided_liquid: 2.0,
            stretch_vapour: 1.4,
            stretch_supercritical: 1.0,
            sat_band: 0.05,
            crit_band: 0.05,
            p_refine: 6.0,
            dlnp_refine: 0.008,
            ny_refine: 256,
            band_margin: 0.25,
            subtriple_decades: 3.0,
        }
    }
}

/// Why a tabular update was answered by HEOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FallbackReason {
    /// Outside the tabulated pressure strips or enthalpy / temperature
    /// bounds (also non-finite or non-positive inputs).
    OutOfRange,
    /// In the near-critical band (strip `[p_s, p_c2]` between the band
    /// enthalpies, or saturation inputs above `p_s`).
    CriticalBand,
    /// A node of the cell (or of the saturation curve) could not be
    /// computed by HEOS.
    InvalidCell,
    /// A (p, T) input within the saturation-curve band (HEOS decides, and
    /// rejects states on the curve), or a pseudo-pure (p, h) / (p, u)
    /// input within 1 % of a latent heat of the bubble or dew line.
    PhaseBoundary,
    /// An input pair the tables do not serve.
    UnsupportedInput,
}

const NREASON: usize = 5;

impl FallbackReason {
    fn index(self) -> usize {
        self as usize
    }
}

/// Usage statistics of one fluid's tables.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TabularStats {
    /// Updates answered from the tables.
    pub table_hits: u64,
    /// Updates answered by HEOS, per [`FallbackReason`] (in declaration
    /// order: OutOfRange, CriticalBand, InvalidCell, PhaseBoundary,
    /// UnsupportedInput).
    pub fallbacks: [u64; NREASON],
    /// 2-D tiles built so far / that exist.
    pub tiles_built: usize,
    /// Total number of 2-D tiles over all regions.
    pub tiles_total: usize,
    /// Heap bytes held by built tiles (2-D and saturation / bound curves).
    pub bytes: usize,
    /// Cells of the built tiles that passed through the cell-centre check.
    pub cells_checked: usize,
    /// Of those, cells rejected for T, ρ or cp (their states go to HEOS).
    pub cells_rejected: usize,
    /// Cells whose μ or k (only) was rejected (evaluated directly).
    pub cells_transport_rejected: usize,
}

impl TabularStats {
    /// All fallbacks.
    #[must_use]
    pub fn fallback_total(&self) -> u64 {
        self.fallbacks.iter().sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StripKind {
    SubTriple,
    Saturation,
    NearCritical,
    Supercritical,
}

#[derive(Debug)]
struct Strip {
    kind: StripKind,
    p_lo: f64,
    p_hi: f64,
    /// Region indices, ordered by enthalpy.
    regions: Vec<usize>,
}

/// The saturation curve evaluated at one pressure: physical values and
/// d/d(ln p) slopes of every quantity in [`sample`]'s `S_*` order.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SatEval {
    pub v: [f64; NSAT],
    pub dv: [f64; NSAT],
}

/// A state the tables can answer.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Point {
    Single {
        p: f64,
        h: f64,
        t: f64,
        /// Internal energy when it was the input (PUmass / PUmolar).
        u: Option<f64>,
        it: Interp,
        phase: Phase,
    },
    Two {
        p: f64,
        q: f64,
        t: f64,
        rho: f64,
        h: f64,
        /// Internal energy when it was the input.
        u: Option<f64>,
        sat: SatEval,
    },
}

/// What an inverse lookup matches along an isobar.
#[derive(Debug, Clone, Copy)]
enum Target {
    LnT(f64),
    U(f64),
}

enum SolveErr {
    Below,
    Above,
    Invalid,
}

/// The lazily built tables of one fluid.  Shareable (`Send + Sync`); each
/// thread uses its own [`TabularState`]s.
#[derive(Debug)]
pub struct TabularFluid {
    fluid: Arc<Fluid>,
    cfg: TabularConfig,
    lines: Vec<Line>,
    regions: Vec<Region>,
    /// True for the liquid-like side (liquid, near-critical low) — used for
    /// the PT phase flag.
    liquid_side: Vec<bool>,
    strips: Vec<Strip>,
    sat: Option<usize>,
    pure: bool,
    p_s: f64,
    /// (p_s or p_t, p_c2, p_c3).
    p_band: (f64, f64, f64),
    h_band: (f64, f64),
    hits: AtomicU64,
    fallbacks: [AtomicU64; NREASON],
}

/// Columns of a strip `[x0, x1]` whose mean spacing is at most `dlnp`, and
/// its axis with `refine` fine knots per column.
fn strip_grid(x0: f64, x1: f64, dlnp: f64, refine: usize, stretch: f64) -> (usize, Axis) {
    let ncols = (((x1 - x0) / dlnp).ceil() as usize).max(2);
    (ncols, Axis::new(x0, x1, ncols * refine, stretch))
}

impl TabularFluid {
    /// Tables for `fluid` with the given resolution.  Only the strip
    /// geometry and the critical-band enthalpies (a few dozen HEOS
    /// saturation states) are computed here; every table is built lazily.
    pub fn new(fluid: Arc<Fluid>, cfg: TabularConfig) -> Result<TabularFluid> {
        let bad = |what: &str| HeosError::Value(format!("invalid tabular configuration: {what}"));
        if !(cfg.dlnp > 0.0 && cfg.dlnp_subtriple > 0.0) {
            return Err(bad("dlnp"));
        }
        if cfg.sat_refine == 0
            || cfg.ny_liquid < 3
            || cfg.ny_vapour < 3
            || cfg.ny_near_critical < 3
            || cfg.ny_supercritical < 3
            || cfg.ny_refine < 3
            || !(cfg.dlnt > 0.0 && cfg.supercritical_ratio > 1.0)
        {
            return Err(bad("node counts"));
        }
        if !(cfg.sat_band > 0.0
            && cfg.sat_band < 1.0
            && cfg.crit_band > 0.0
            && cfg.band_margin >= 0.0)
        {
            return Err(bad("bands"));
        }
        let want = (fluid.has_viscosity_model(), fluid.has_conductivity_model());
        let pt = fluid.p_triple();
        let psm = fluid.p_max_sat();
        let pc = fluid.p_critical();
        let pmax = fluid.p_max();
        let tmax = fluid.t_max();
        if !(pt > 0.0 && psm > pt && pc > 0.0 && pmax > pc && tmax > fluid.t_critical()) {
            return Err(value_err!(
                "fluid {} has no usable range for tables (p_triple={pt}, p_sat,max={psm}, p_max={pmax})",
                fluid.name()
            ));
        }
        let p_s = (1.0 - cfg.sat_band) * psm;
        let p_c2 = (1.0 + cfg.crit_band) * pc.max(psm);

        let mut lines = Vec::new();
        let mut regions = Vec::new();
        let mut liquid_side = Vec::new();
        let mut strips = Vec::new();
        let mut sat = None;
        let line_bound = |idx: usize, comp: usize, mul: usize| Bound::Line { idx, comp, mul };
        let verify = region::Verify {
            thermo: cfg.verify_tol,
            transport: cfg.verify_tol_transport,
        };
        // Stretch of a region spanning [t_lo, t_hi] (0 when unknown).
        let ln_ratio = |t_lo: Option<f64>, t_hi: Option<f64>, mult: f64| -> f64 {
            match (t_lo, t_hi) {
                (Some(a), Some(b)) if a > 0.0 && b > a => mult * math::ln(b / a),
                _ => 0.0,
            }
        };
        let t_low = |p: f64| sample::t_lower(&fluid, p).ok();
        let t_sat = |p: f64| sample::flash_sat(&fluid, p).ok().map(|(l, _)| l.t);
        let t_ph = |p: f64, h: f64| sample::flash_ph(&fluid, p, h).ok().map(|s| s.t);
        // Nodes across a region: at least `ny_min`, and enough that the
        // widest of its isobars at p_lo, p_mid, p_hi (bounds `t(p)`) has
        // nodes at most `dlnt` apart in ln T on average.
        let ny_for =
            |ps: [f64; 3], t: &dyn Fn(f64) -> (Option<f64>, Option<f64>), ny_min: usize| -> usize {
                let span = ps
                    .iter()
                    .filter_map(|&p| match t(p) {
                        (Some(a), Some(b)) if a > 0.0 && b > a => Some(math::ln(b / a)),
                        _ => None,
                    })
                    .fold(0.0f64, f64::max);
                ny_min
                    .max((span / cfg.dlnt).ceil() as usize + 1)
                    .min(cfg.ny_max)
            };

        // Vapour below the triple point.
        if cfg.subtriple_decades > 0.0 {
            let p_lo = pt * math::pow(10.0, -cfg.subtriple_decades);
            let p_hi = 0.9999 * pt;
            let (x0, x1) = (math::ln(p_lo), math::ln(p_hi));
            let (ncols, ax) = strip_grid(x0, x1, cfg.dlnp_subtriple, 1, 0.0);
            let t_gas = fluid.t_min().max(fluid.t_triple()) + SUBTRIPLE_T_OFFSET;
            let lo = lines.len();
            lines.push(Line::new(LineKind::GasIsotherm(t_gas), ax, 1, ncols + 1));
            lines.push(Line::new(LineKind::GasIsotherm(tmax), ax, 1, ncols + 1));
            regions.push(Region::new(
                line_bound(lo, 0, 1),
                line_bound(lo + 1, 0, 1),
                ax,
                1,
                ncols + 1,
                ny_for(
                    [p_lo, p_lo, p_hi],
                    &|_| (Some(t_gas), Some(tmax)),
                    cfg.ny_vapour,
                ),
                (ln_ratio(Some(t_gas), Some(tmax), cfg.stretch_vapour), 0.0),
                want.0,
                want.1,
                verify,
            ));
            liquid_side.push(false);
            strips.push(Strip {
                kind: StripKind::SubTriple,
                p_lo,
                p_hi,
                regions: vec![regions.len() - 1],
            });
        }

        // Liquid and vapour either side of the dome.
        let p_b_hi = p_s.max(pt);
        if p_s > pt {
            let (x0, x1) = (math::ln(pt), math::ln(p_s));
            let m = cfg.sat_refine;
            let p_mid = (pt * p_s).sqrt();
            let (ncols, ax) = strip_grid(x0, x1, cfg.dlnp, m, cfg.stretch_sat_axis);
            let si = lines.len();
            lines.push(Line::new(
                LineKind::Sat {
                    want_mu: want.0,
                    want_k: want.1,
                },
                ax,
                1,
                ncols * m + 1,
            ));
            lines.push(Line::new(LineKind::TLower, ax, m, ncols + 1));
            lines.push(Line::new(LineKind::Isotherm(tmax), ax, m, ncols + 1));
            sat = Some(si);
            let r0 = regions.len();
            regions.push(Region::new(
                line_bound(si + 1, 0, 1),
                line_bound(si, S_HL, m),
                ax,
                m,
                ncols + 1,
                ny_for([pt, p_mid, p_s], &|p| (t_low(p), t_sat(p)), cfg.ny_liquid),
                (
                    ln_ratio(t_low(p_mid), t_sat(p_mid), cfg.stretch_liquid),
                    cfg.two_sided_liquid,
                ),
                want.0,
                want.1,
                verify,
            ));
            liquid_side.push(true);
            regions.push(Region::new(
                line_bound(si, S_HV, m),
                line_bound(si + 2, 0, 1),
                ax,
                m,
                ncols + 1,
                ny_for([pt, p_mid, p_s], &|p| (t_sat(p), Some(tmax)), cfg.ny_vapour),
                (ln_ratio(t_sat(p_mid), Some(tmax), cfg.stretch_vapour), 0.0),
                want.0,
                want.1,
                verify,
            ));
            liquid_side.push(false);
            strips.push(Strip {
                kind: StripKind::Saturation,
                p_lo: pt,
                p_hi: p_s,
                regions: vec![r0, r0 + 1],
            });
        }

        // Near-critical strip with its fixed enthalpy band.  The band covers
        // the dome at every pressure of the strip: h_l rises and h_v falls
        // towards the critical point, which the sampled extremes confirm.
        let h_band = {
            let nsamp = 16;
            let (mut hl_min, mut hv_max) = (f64::INFINITY, f64::NEG_INFINITY);
            let mut dh_s = f64::NAN;
            for i in 0..=nsamp {
                // Geometric from p_s to 1e-4 below p_sat,max.
                let p = p_b_hi * math::pow((psm * (1.0 - 1e-4)) / p_b_hi, i as f64 / nsamp as f64);
                let Ok(s) = sample::sample_sat(&fluid, p, (false, false)) else {
                    continue;
                };
                if i == 0 {
                    dh_s = s[S_HV] - s[S_HL];
                }
                hl_min = hl_min.min(s[S_HL]);
                hv_max = hv_max.max(s[S_HV]);
            }
            if !(dh_s.is_finite() && hl_min.is_finite() && hv_max.is_finite()) {
                return Err(saturation_err!(
                    "fluid {}: saturation states near the critical point failed",
                    fluid.name()
                ));
            }
            let m = cfg.band_margin * dh_s;
            (hl_min - m, hv_max + m)
        };
        // Above the saturation strip:
        // - [p_s, p_c2]: near-critical, the band falls back to HEOS;
        // - [p_c2, p_c3]: the band is tabulated on a fine grid of its own
        //   (the Widom line's cp peak is still sharp, but every state is
        //   single-phase);
        // - [p_c3, p_max]: supercritical, split along T = r·T_lower(p) into
        //   a dense-fluid region (cold compressed liquid near the melting
        //   line varies on a scale of a few kelvin) and a gas-like region.
        // Each is further split at the melting line's segment ends, where
        // T_lower(p) has a slope discontinuity that a cubic in ln p across
        // the kink would smear.
        let p_c3 = (cfg.p_refine * pc).clamp(p_c2, pmax);
        let mut breaks: Vec<f64> = Vec::new();
        // Segment ends closer than 1 % (e.g. 208.566000 / 208.566566 MPa for
        // Water's ice Ih/III junction) are one break: a strip narrower than
        // the knot-slope step could not be tabulated.
        for bp in fluid
            .melting_line()
            .map(|m| m.breakpoints())
            .unwrap_or_default()
        {
            if breaks.last().is_none_or(|&l| bp > l * 1.01) {
                breaks.push(bp);
            }
        }
        let mut pieces = Vec::new();
        for (p_lo, p_hi, kind) in [(p_b_hi, p_c2, 0u8), (p_c2, p_c3, 1), (p_c3, pmax, 2)] {
            if p_hi.is_nan() || p_hi <= p_lo {
                continue;
            }
            let mut a = p_lo;
            // Breaks closer than 1 % to a piece end would only make slivers.
            // Pieces stop 1e-9 short of a break on either side: the end
            // column's pressure exp(ln p) must not round onto the other
            // segment, whose T_lower differs from the one its inward slope
            // samples (Water's ice V/VI junction jumps by 0.8 K).  States in
            // the 2e-9 gap go to HEOS.
            // The supercritical strip is also cut into pieces of at most
            // `supercritical_ratio` in pressure, so each piece's stretch
            // (set at its mid pressure) fits the whole piece.
            let mut cuts: Vec<(f64, f64)> = breaks
                .iter()
                .filter(|&&bp| bp > p_lo * 1.01 && bp < p_hi / 1.01)
                .map(|&bp| (bp * (1.0 - 1e-9), bp * (1.0 + 1e-9)))
                .collect();
            cuts.push((p_hi, p_hi));
            for (end, next) in cuts {
                let n = if kind == 2 {
                    (math::ln(end / a) / math::ln(cfg.supercritical_ratio))
                        .ceil()
                        .max(1.0) as usize
                } else {
                    1
                };
                for k in 0..n {
                    let lo_k = if k == 0 {
                        a
                    } else {
                        a * math::pow(end / a, k as f64 / n as f64)
                    };
                    let hi_k = if k + 1 == n {
                        end
                    } else {
                        a * math::pow(end / a, (k + 1) as f64 / n as f64)
                    };
                    pieces.push((lo_k, hi_k, kind));
                }
                a = next;
            }
        }
        for (p_lo, p_hi, kind) in pieces {
            let (x0, x1) = (math::ln(p_lo), math::ln(p_hi));
            let (dlnp, axs) = match kind {
                1 => (
                    cfg.dlnp_refine,
                    if p_lo == p_c2 {
                        cfg.stretch_refine_axis
                    } else {
                        0.0
                    },
                ),
                _ => (cfg.dlnp, 0.0),
            };
            let (ncols, ax) = strip_grid(x0, x1, dlnp, 1, axs);
            let p_mid = (p_lo * p_hi).sqrt();
            let ps3 = [p_lo, p_mid, p_hi];
            let mut ids = Vec::new();
            let mut add = |regions: &mut Vec<Region>, lo_b, hi_b, ny, stretch, liquid: bool| {
                regions.push(Region::new(
                    lo_b,
                    hi_b,
                    ax,
                    1,
                    ncols + 1,
                    ny,
                    stretch,
                    want.0,
                    want.1,
                    verify,
                ));
                liquid_side.push(liquid);
                ids.push(regions.len() - 1);
            };
            let lo = lines.len();
            lines.push(Line::new(LineKind::TLower, ax, 1, ncols + 1));
            lines.push(Line::new(LineKind::Isotherm(tmax), ax, 1, ncols + 1));
            if kind < 2 {
                let a_low = ln_ratio(t_low(p_mid), t_ph(p_mid, h_band.0), cfg.stretch_liquid);
                let a_high = ln_ratio(t_ph(p_mid, h_band.1), Some(tmax), cfg.stretch_vapour);
                add(
                    &mut regions,
                    line_bound(lo, 0, 1),
                    Bound::Const(h_band.0),
                    ny_for(
                        ps3,
                        &|p| (t_low(p), t_ph(p, h_band.0)),
                        cfg.ny_near_critical,
                    ),
                    (a_low, cfg.two_sided_liquid),
                    true,
                );
                if kind == 1 {
                    add(
                        &mut regions,
                        Bound::Const(h_band.0),
                        Bound::Const(h_band.1),
                        cfg.ny_refine,
                        (0.0, 0.0),
                        false,
                    );
                }
                add(
                    &mut regions,
                    Bound::Const(h_band.1),
                    line_bound(lo + 1, 0, 1),
                    ny_for(
                        ps3,
                        &|p| (t_ph(p, h_band.1), Some(tmax)),
                        cfg.ny_near_critical,
                    ),
                    (a_high, 0.0),
                    false,
                );
            } else {
                let r = cfg.supercritical_split;
                lines.push(Line::new(LineKind::TLowerScaled(r), ax, 1, ncols + 1));
                let t_split = t_low(p_mid).map(|t| r * t);
                add(
                    &mut regions,
                    line_bound(lo, 0, 1),
                    line_bound(lo + 2, 0, 1),
                    ny_for(
                        ps3,
                        &|p| (t_low(p), t_low(p).map(|t| r * t)),
                        cfg.ny_supercritical,
                    ),
                    (
                        ln_ratio(t_low(p_mid), t_split, cfg.stretch_liquid),
                        cfg.two_sided_liquid,
                    ),
                    false,
                );
                add(
                    &mut regions,
                    line_bound(lo + 2, 0, 1),
                    line_bound(lo + 1, 0, 1),
                    ny_for(
                        ps3,
                        &|p| (t_low(p).map(|t| r * t), Some(tmax)),
                        cfg.ny_supercritical,
                    ),
                    (
                        ln_ratio(t_split, Some(tmax), cfg.stretch_supercritical),
                        0.0,
                    ),
                    false,
                );
            }
            strips.push(Strip {
                kind: if kind < 2 {
                    StripKind::NearCritical
                } else {
                    StripKind::Supercritical
                },
                p_lo,
                p_hi,
                regions: ids,
            });
        }

        Ok(TabularFluid {
            pure: fluid.is_pure(),
            fluid,
            cfg,
            lines,
            regions,
            liquid_side,
            strips,
            sat,
            p_s,
            p_band: (p_b_hi, p_c2, p_c3),
            h_band,
            hits: AtomicU64::new(0),
            fallbacks: Default::default(),
        })
    }

    /// The process-wide tables of `fluid` with the default configuration,
    /// created on first request.  Every [`TabularState`] of a fluid should
    /// share them so tiles are built once.
    pub fn shared(fluid: &Arc<Fluid>) -> Result<Arc<TabularFluid>> {
        type Registry = Mutex<HashMap<String, Arc<TabularFluid>>>;
        static REGISTRY: OnceLock<Registry> = OnceLock::new();
        let reg = REGISTRY.get_or_init(|| Mutex::new(HashMap::new()));
        // A panic while the lock was held cannot leave the map inconsistent
        // (single insert/lookup); keep serving.
        let mut map = reg.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = map.get(fluid.name()) {
            return Ok(t.clone());
        }
        let t = Arc::new(TabularFluid::new(fluid.clone(), TabularConfig::default())?);
        map.insert(fluid.name().to_owned(), t.clone());
        Ok(t)
    }

    /// The shared default tables of a fluid looked up by name or alias
    /// ([`TabularFluid::shared`]).
    pub fn by_name(name: &str) -> Result<Arc<TabularFluid>> {
        TabularFluid::shared(&Fluid::by_name(name)?)
    }

    /// The fluid.
    pub fn fluid(&self) -> &Arc<Fluid> {
        &self.fluid
    }

    // The fluid constants core's `EosSource` reads, with `Fluid`'s names and
    // values (the tables do not change them).

    /// Critical pressure \[Pa\].
    pub fn p_critical(&self) -> f64 {
        self.fluid.p_critical()
    }
    /// Critical temperature \[K\].
    pub fn t_critical(&self) -> f64 {
        self.fluid.t_critical()
    }
    /// Minimum temperature of the EOS \[K\].
    pub fn t_min(&self) -> f64 {
        self.fluid.t_min()
    }
    /// Maximum temperature of the EOS \[K\].
    pub fn t_max(&self) -> f64 {
        self.fluid.t_max()
    }
    /// Triple-point temperature \[K\].
    pub fn t_triple(&self) -> f64 {
        self.fluid.t_triple()
    }
    /// Melting temperature at `p` \[K\]: `None` without a melting line,
    /// `Some(Err)` when the curve rejects `p` (as `EosSource` expects).
    pub fn melting_temperature(&self, p: f64) -> Option<Result<f64>> {
        self.fluid.melting_line().map(|m| m.t_of_p(p))
    }

    /// The resolution in use.
    pub fn config(&self) -> &TabularConfig {
        &self.cfg
    }

    /// A fresh state on these tables.
    pub fn state(self: &Arc<Self>) -> TabularState {
        TabularState::new(self.clone())
    }

    /// The pressure below which saturation states are tabulated
    /// (`(1 − ε_s)·p_sat,max`) \[Pa\].
    pub fn p_saturation_limit(&self) -> f64 {
        self.p_s
    }

    /// The near-critical fallback band in mass enthalpy \[J/kg\]: states of
    /// the near-critical strip with `h` strictly inside go to HEOS.
    pub fn critical_band_enthalpy(&self) -> (f64, f64) {
        self.h_band
    }

    /// Pressure range `[p_lo, p_hi]` of the near-critical strip \[Pa\].
    pub fn critical_band_pressure(&self) -> (f64, f64) {
        (self.p_band.0, self.p_band.1)
    }

    /// Pressure range `[p_c2, p_c3]` \[Pa\] where the band enthalpies are
    /// tabulated on the refined grid.
    pub fn refined_band_pressure(&self) -> (f64, f64) {
        (self.p_band.1, self.p_band.2)
    }

    /// Usage statistics.
    pub fn stats(&self) -> TabularStats {
        let mut st = TabularStats {
            table_hits: self.hits.load(Ordering::Relaxed),
            ..Default::default()
        };
        for (i, f) in self.fallbacks.iter().enumerate() {
            st.fallbacks[i] = f.load(Ordering::Relaxed);
        }
        for r in &self.regions {
            let (n, b) = r.usage();
            st.tiles_built += n;
            st.tiles_total += r.tile_count();
            st.bytes += b;
            let (c, r, t) = r.rejections();
            st.cells_checked += c;
            st.cells_rejected += r;
            st.cells_transport_rejected += t;
        }
        st.bytes += self.lines.iter().map(|l| l.bytes()).sum::<usize>();
        st
    }

    /// Reset the hit / fallback counters (tiles stay built).
    pub fn reset_counters(&self) {
        self.hits.store(0, Ordering::Relaxed);
        for f in &self.fallbacks {
            f.store(0, Ordering::Relaxed);
        }
    }

    /// Build every tile of every table now.  Only for measurements (build
    /// time and memory of a complete table set); normal use builds tiles on
    /// first touch.
    pub fn build_all(&self) {
        for (ri, r) in self.regions.iter().enumerate() {
            let _ = ri;
            for i in (0..r.nx - 1).step_by(region::TILE) {
                for j in (0..r.ny - 1).step_by(region::TILE) {
                    let eta = (j as f64 + 0.5) / (r.ny - 1) as f64;
                    let x = 0.5 * (r.x(i) + r.x(i + 1));
                    let _ = r.eval_raw(&self.lines, &self.fluid, r.locate_x(x), eta);
                }
            }
        }
        for l in &self.lines {
            for k in 0..l.n - 1 {
                let _ = l.eval1_any(&self.fluid, l.x(k));
            }
        }
    }

    pub(crate) fn record(&self, r: std::result::Result<(), FallbackReason>) {
        match r {
            Ok(()) => self.hits.fetch_add(1, Ordering::Relaxed),
            Err(f) => self.fallbacks[f.index()].fetch_add(1, Ordering::Relaxed),
        };
    }

    // ------------------------------------------------------------------
    // Lookups
    // ------------------------------------------------------------------

    fn strip(&self, p: f64) -> std::result::Result<&Strip, FallbackReason> {
        if !(p.is_finite() && p > 0.0) {
            return Err(FallbackReason::OutOfRange);
        }
        self.strips
            .iter()
            .find(|s| p >= s.p_lo && p <= s.p_hi)
            .ok_or(FallbackReason::OutOfRange)
    }

    pub(crate) fn sat_eval(&self, x: f64) -> std::result::Result<SatEval, FallbackReason> {
        let li = self.sat.ok_or(FallbackReason::OutOfRange)?;
        let mut s = SatEval {
            v: [f64::NAN; NSAT],
            dv: [f64::NAN; NSAT],
        };
        if self.lines[li].eval(&self.fluid, x, &mut s.v, &mut s.dv) {
            Ok(s)
        } else {
            Err(FallbackReason::InvalidCell)
        }
    }

    fn bound_at(
        &self,
        b: Bound,
        x: f64,
        sat: Option<&SatEval>,
    ) -> std::result::Result<(f64, f64), FallbackReason> {
        match b {
            Bound::Const(h) => Ok((h, 0.0)),
            Bound::Line { idx, comp, .. } => {
                if Some(idx) == self.sat {
                    let s = sat.ok_or(FallbackReason::InvalidCell)?;
                    Ok((s.v[comp], s.dv[comp]))
                } else {
                    self.lines[idx]
                        .eval1(&self.fluid, x)
                        .ok_or(FallbackReason::InvalidCell)
                }
            }
        }
    }

    /// HEOS's single-phase flag after a (p, h) / (p, u) flash
    /// (`recalculate_singlephase_phase`).
    fn phase_ph(&self, p: f64, t: f64, rhomass: f64) -> Phase {
        let f = &self.fluid;
        let rhomolar = rhomass / f.molar_mass();
        if p > f.p_critical() {
            if t > f.t_critical() {
                Phase::Supercritical
            } else {
                Phase::SupercriticalLiquid
            }
        } else if t > f.t_critical() {
            Phase::SupercriticalGas
        } else if rhomolar > f.rhomolar_critical() {
            Phase::Liquid
        } else {
            Phase::Gas
        }
    }

    /// HEOS's phase flag after a (p, T) flash.
    fn phase_pt(&self, p: f64, t: f64, liquid_side: bool) -> Phase {
        let f = &self.fluid;
        if p > f.p_critical() {
            if t > f.t_critical() {
                Phase::Supercritical
            } else {
                Phase::SupercriticalLiquid
            }
        } else if t > f.t_critical() {
            Phase::SupercriticalGas
        } else if liquid_side {
            Phase::Liquid
        } else {
            Phase::Gas
        }
    }

    fn two_t(&self, sat: &SatEval, q: f64) -> f64 {
        if self.pure {
            sat.v[S_TL]
        } else {
            q * sat.v[S_TV] + (1.0 - q) * sat.v[S_TL]
        }
    }

    /// A two-phase point, mixed as HEOS mixes SatL / SatV.
    fn two(&self, p: f64, q: f64, sat: SatEval, h: Option<f64>, u: Option<f64>) -> Point {
        let rho = 1.0 / (q / sat.v[S_RV] + (1.0 - q) / sat.v[S_RL]);
        let h = h.unwrap_or_else(|| state::mix(q, sat.v[S_HL], sat.v[S_HV]));
        Point::Two {
            p,
            q,
            t: self.two_t(&sat, q),
            rho,
            h,
            u,
            sat,
        }
    }

    fn single(
        &self,
        ri: usize,
        x: f64,
        p: f64,
        h: f64,
        sat: Option<&SatEval>,
    ) -> std::result::Result<Point, FallbackReason> {
        let r = &self.regions[ri];
        let lo = self.bound_at(r.lo, x, sat)?;
        let hi = self.bound_at(r.hi, x, sat)?;
        let it = r.eval_ph(&self.lines, &self.fluid, x, p, h, lo, hi)?;
        let t = it.v[P_T];
        Ok(Point::Single {
            p,
            h,
            t,
            u: None,
            it,
            phase: self.phase_ph(p, t, it.v[P_RHO]),
        })
    }

    /// (p, h) lookup.
    pub(crate) fn lookup_ph(&self, p: f64, h: f64) -> std::result::Result<Point, FallbackReason> {
        if !h.is_finite() {
            return Err(FallbackReason::OutOfRange);
        }
        let strip = self.strip(p)?;
        let x = math::ln(p);
        match strip.kind {
            StripKind::Saturation => {
                let sat = self.sat_eval(x)?;
                let (hl, hv) = (sat.v[S_HL], sat.v[S_HV]);
                let q = (h - hl) / (hv - hl);
                if !self.pure && (q.abs() < PSEUDO_PH_BAND || (q - 1.0).abs() < PSEUDO_PH_BAND) {
                    return Err(FallbackReason::PhaseBoundary);
                }
                if q < -Q_WINDOW {
                    self.single(strip.regions[0], x, p, h, Some(&sat))
                } else if q > 1.0 + Q_WINDOW {
                    self.single(strip.regions[1], x, p, h, Some(&sat))
                } else {
                    Ok(self.two(p, q, sat, Some(h), None))
                }
            }
            StripKind::NearCritical => {
                let r = &strip.regions;
                if h <= self.h_band.0 {
                    self.single(r[0], x, p, h, None)
                } else if h >= self.h_band.1 {
                    self.single(r[r.len() - 1], x, p, h, None)
                } else if r.len() == 3 {
                    self.single(r[1], x, p, h, None)
                } else {
                    Err(FallbackReason::CriticalBand)
                }
            }
            _ => {
                // Contiguous regions sharing curve bounds: the first whose
                // upper bound is at or above h.
                let r = &strip.regions;
                for &ri in &r[..r.len() - 1] {
                    let (hi, _) = self.bound_at(self.regions[ri].hi, x, None)?;
                    if h <= hi {
                        return self.single(ri, x, p, h, None);
                    }
                }
                self.single(r[r.len() - 1], x, p, h, None)
            }
        }
    }

    /// (p, Q) lookup.
    pub(crate) fn lookup_pq(&self, p: f64, q: f64) -> std::result::Result<Point, FallbackReason> {
        if !(0.0..=1.0).contains(&q) {
            return Err(FallbackReason::OutOfRange);
        }
        let strip = self.strip(p)?;
        match strip.kind {
            StripKind::Saturation => Ok(self.two(p, q, self.sat_eval(math::ln(p))?, None, None)),
            StripKind::NearCritical | StripKind::Supercritical => Err(FallbackReason::CriticalBand),
            StripKind::SubTriple => Err(FallbackReason::OutOfRange),
        }
    }

    /// (Q, T) lookup: Newton on the interpolated T_sat(ln p), started from
    /// HEOS's own saturation pressure correlation (superancillary or
    /// ancillary), so the result is the table's p_sat(T), consistent with
    /// its PQ states.
    pub(crate) fn lookup_qt(&self, q: f64, t: f64) -> std::result::Result<Point, FallbackReason> {
        let li = self.sat.ok_or(FallbackReason::OutOfRange)?;
        if !(t.is_finite() && (0.0..=1.0).contains(&q)) {
            return Err(FallbackReason::OutOfRange);
        }
        // Pseudo-pure QT is only defined at Q = 0 / 1; HEOS raises the error.
        if !self.pure && q != 0.0 && q != 1.0 {
            return Err(FallbackReason::UnsupportedInput);
        }
        let comp = if self.pure || q == 0.0 { S_TL } else { S_TV };
        let line = &self.lines[li];
        let (xa, xb) = (line.x(0), line.x(line.n - 1));
        let f = &self.fluid;
        let guess = match &f.superanc {
            Some(sa) if self.pure => sa.p(t),
            _ => {
                let a = if comp == S_TL { &f.anc.p_l } else { &f.anc.p_v };
                a.evaluate(t).unwrap_or(f64::NAN)
            }
        };
        let mut x = if guess.is_finite() && guess > 0.0 {
            math::ln(guess).clamp(xa, xb)
        } else {
            0.5 * (xa + xb)
        };
        // Monotone T_sat(x): Newton with the curve's exact slope; a handful
        // of iterations from the correlation's guess.
        let mut ok = false;
        for _ in 0..40 {
            let s = self.sat_eval(x)?;
            let dx = (t - s.v[comp]) / s.dv[comp];
            if !dx.is_finite() {
                return Err(FallbackReason::InvalidCell);
            }
            let xn = (x + dx).clamp(xa, xb);
            if xn == x || (xn - x).abs() < 1e-15 * x.abs().max(1.0) {
                x = xn;
                ok = true;
                break;
            }
            x = xn;
        }
        let sat = self.sat_eval(x)?;
        let tol = 1e-12 * t;
        if !ok || (sat.v[comp] - t).abs() > tol {
            return Err(if x == xa || x == xb {
                FallbackReason::OutOfRange
            } else {
                FallbackReason::InvalidCell
            });
        }
        let p = math::exp(x);
        match self.two(p, q, sat, None, None) {
            Point::Two {
                p,
                q,
                rho,
                h,
                u,
                sat,
                ..
            } => Ok(Point::Two {
                p,
                q,
                t,
                rho,
                h,
                u,
                sat,
            }),
            other => Ok(other),
        }
    }

    /// Solve `target(η) = value` along the isobar in region `ri`.
    fn solve(
        &self,
        ri: usize,
        x: f64,
        p: f64,
        target: Target,
        sat: Option<&SatEval>,
    ) -> std::result::Result<(Interp, f64), SolveErr> {
        let r = &self.regions[ri];
        let (lo, dlo) = self.bound_at(r.lo, x, sat).map_err(|_| SolveErr::Invalid)?;
        let (hi, dhi) = self.bound_at(r.hi, x, sat).map_err(|_| SolveErr::Invalid)?;
        let w = hi - lo;
        if w.is_nan() || w <= 0.0 {
            return Err(SolveErr::Invalid);
        }
        let cell = r.locate_x(x);
        let eval = |eta: f64| -> Option<(f64, f64, region::RawEval)> {
            let raw = r.eval_raw(&self.lines, &self.fluid, cell, eta)?;
            Some(match target {
                Target::LnT(_) => (raw.f[P_T], raw.fy[P_T], raw),
                Target::U(_) => {
                    let inv_rho = math::exp(-raw.f[P_RHO]);
                    let h = lo + r.stretch.fwd(eta) * w;
                    (
                        h - p * inv_rho,
                        r.stretch.deriv(eta) * w + p * inv_rho * raw.fy[P_RHO],
                        raw,
                    )
                }
            })
        };
        let goal = match target {
            Target::LnT(v) | Target::U(v) => v,
        };
        let (v0, _, raw0) = eval(0.0).ok_or(SolveErr::Invalid)?;
        let (v1, _, raw1) = eval(1.0).ok_or(SolveErr::Invalid)?;
        if v1.is_nan() || v0.is_nan() || v1 <= v0 {
            return Err(SolveErr::Invalid);
        }
        let finish = |eta: f64, raw: &region::RawEval| {
            let xi = r.stretch.fwd(eta);
            (r.to_ph(raw, p, xi, eta, w, dlo, dhi), lo + xi * w)
        };
        if goal < v0 {
            return Err(SolveErr::Below);
        }
        if goal > v1 {
            return Err(SolveErr::Above);
        }
        if goal == v0 {
            return Ok(finish(0.0, &raw0));
        }
        if goal == v1 {
            return Ok(finish(1.0, &raw1));
        }
        // Safeguarded Newton on η ∈ [a, b] with goal bracketed; falls back
        // to bisection whenever a step would leave the bracket.
        let (mut a, mut b) = (0.0f64, 1.0f64);
        let mut eta = (goal - v0) / (v1 - v0);
        let scale = goal.abs().max(1.0);
        for _ in 0..100 {
            let (v, dv, raw) = eval(eta).ok_or(SolveErr::Invalid)?;
            let res = v - goal;
            if res.abs() <= 4.0 * f64::EPSILON * scale {
                return Ok(finish(eta, &raw));
            }
            if res < 0.0 {
                a = eta;
            } else {
                b = eta;
            }
            let mut next = eta - res / dv;
            if !(next > a && next < b) || !next.is_finite() {
                next = 0.5 * (a + b);
            }
            if b - a <= 4.0 * f64::EPSILON {
                return Ok(finish(eta, &raw));
            }
            eta = next;
        }
        Err(SolveErr::Invalid)
    }

    fn inverse(
        &self,
        p: f64,
        target: Target,
        pt_t: Option<f64>,
    ) -> std::result::Result<Point, FallbackReason> {
        let strip = self.strip(p)?;
        let x = math::ln(p);
        let goal = match target {
            Target::LnT(v) | Target::U(v) => v,
        };
        if !goal.is_finite() {
            return Err(FallbackReason::OutOfRange);
        }
        let mut sat = None;
        let ri = match strip.kind {
            StripKind::Saturation => {
                let s = self.sat_eval(x)?;
                sat = Some(s);
                match target {
                    Target::LnT(_) => {
                        let t = pt_t.unwrap_or(f64::NAN);
                        let (tl, tv) = (s.v[S_TL], s.v[S_TV]);
                        let (bl, bv) = if self.pure {
                            (
                                PT_SAT_BAND * s.dv[S_TL].abs(),
                                PT_SAT_BAND * s.dv[S_TV].abs(),
                            )
                        } else {
                            (
                                PSEUDO_PT_BAND * s.dv[S_TL].abs(),
                                PSEUDO_PT_BAND * s.dv[S_TV].abs(),
                            )
                        };
                        if t < tl - bl {
                            strip.regions[0]
                        } else if t > tv + bv {
                            strip.regions[1]
                        } else {
                            return Err(FallbackReason::PhaseBoundary);
                        }
                    }
                    Target::U(u) => {
                        let ul = s.v[S_HL] - p / s.v[S_RL];
                        let uv = s.v[S_HV] - p / s.v[S_RV];
                        let q = (u - ul) / (uv - ul);
                        if !self.pure
                            && (q.abs() < PSEUDO_PH_BAND || (q - 1.0).abs() < PSEUDO_PH_BAND)
                        {
                            return Err(FallbackReason::PhaseBoundary);
                        }
                        if q < -Q_WINDOW {
                            strip.regions[0]
                        } else if q > 1.0 + Q_WINDOW {
                            strip.regions[1]
                        } else {
                            let h = state::mix(q, s.v[S_HL], s.v[S_HV]);
                            return Ok(self.two(p, q, s, Some(h), Some(u)));
                        }
                    }
                }
            }
            StripKind::NearCritical | StripKind::Supercritical => {
                // Regions in enthalpy order: the first whose range contains
                // the goal; a goal between two regions is in the band.
                for (k, &ri) in strip.regions.iter().enumerate() {
                    match self.solve(ri, x, p, target, None) {
                        Ok(r) => return self.inverse_point(ri, p, r, target, pt_t),
                        Err(SolveErr::Above) => {}
                        Err(SolveErr::Below) if k == 0 => return Err(FallbackReason::OutOfRange),
                        Err(SolveErr::Below) if strip.kind == StripKind::NearCritical => {
                            return Err(FallbackReason::CriticalBand);
                        }
                        Err(SolveErr::Below) => return Err(FallbackReason::OutOfRange),
                        Err(SolveErr::Invalid) => return Err(FallbackReason::InvalidCell),
                    }
                }
                return Err(FallbackReason::OutOfRange);
            }
            _ => strip.regions[0],
        };
        match self.solve(ri, x, p, target, sat.as_ref()) {
            Ok(r) => self.inverse_point(ri, p, r, target, pt_t),
            Err(SolveErr::Invalid) => Err(FallbackReason::InvalidCell),
            Err(_) => Err(FallbackReason::OutOfRange),
        }
    }

    fn inverse_point(
        &self,
        ri: usize,
        p: f64,
        (it, h): (Interp, f64),
        target: Target,
        pt_t: Option<f64>,
    ) -> std::result::Result<Point, FallbackReason> {
        Ok(match target {
            Target::LnT(_) => {
                let t = pt_t.unwrap_or(it.v[P_T]);
                Point::Single {
                    p,
                    h,
                    t,
                    u: None,
                    it,
                    phase: self.phase_pt(p, t, self.liquid_side[ri]),
                }
            }
            Target::U(u) => Point::Single {
                p,
                h,
                t: it.v[P_T],
                u: Some(u),
                it,
                phase: self.phase_ph(p, it.v[P_T], it.v[P_RHO]),
            },
        })
    }

    /// (p, T) lookup: Newton on the enthalpy through the (p, h) table.
    pub(crate) fn lookup_pt(&self, p: f64, t: f64) -> std::result::Result<Point, FallbackReason> {
        if !(t.is_finite() && t > 0.0) {
            return Err(FallbackReason::OutOfRange);
        }
        // Below the triple pressure HEOS's PT flash refuses many fluids'
        // states (see `sample::flash_pt_gas`); the table must not answer
        // where HEOS raises, so HEOS decides.
        if self.strip(p)?.kind == StripKind::SubTriple {
            return Err(FallbackReason::OutOfRange);
        }
        self.inverse(p, Target::LnT(math::ln(t)), Some(t))
    }

    /// (p, u) lookup (mass internal energy).
    pub(crate) fn lookup_pu(&self, p: f64, u: f64) -> std::result::Result<Point, FallbackReason> {
        self.inverse(p, Target::U(u), None)
    }
}

impl Line {
    /// Evaluate any line (all components), discarding the result; used by
    /// [`TabularFluid::build_all`].
    fn eval1_any(&self, fluid: &Arc<Fluid>, x: f64) -> bool {
        let mut v = [0.0; NSAT];
        let mut dv = [0.0; NSAT];
        self.eval(fluid, x, &mut v, &mut dv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabular_fluid_is_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<TabularFluid>();
        check::<Arc<TabularFluid>>();
        fn send<T: Send>() {}
        send::<TabularState>();
    }

    #[test]
    fn invalid_configuration_is_an_error() {
        let f = Fluid::by_name("Nitrogen").unwrap();
        let cfg = TabularConfig {
            dlnp: 0.0,
            ..TabularConfig::default()
        };
        assert!(TabularFluid::new(f, cfg).is_err());
    }

    #[test]
    fn unused_rho_indices_are_consistent() {
        assert_eq!(sample::S_RL + 1, S_RV);
    }
}
