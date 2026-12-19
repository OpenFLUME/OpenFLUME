//! Turbines and compressors: performance maps, flow characteristics,
//! isentropic work and shaft torque.
//!
//! # Corrected quantities
//!
//! A machine's performance at inlet total state (p_in, T_in) collapses onto
//! corrected flow and speed (dimensional analysis; Saravanamuttoo, Rogers,
//! Cohen, Straznicky & Nix, *Gas Turbine Theory*, 7th ed., Pearson 2017,
//! §4.6 and §8.1; Dixon & Hall, *Fluid Mechanics and Thermodynamics of
//! Turbomachinery*, 7th ed., Butterworth-Heinemann 2014, ch. 1):
//!
//! ```text
//! θ = T_in/T_ref,   δ = p_in/p_ref,   W_c = ṁ √θ / δ,   N_c = N / √θ
//! ```
//!
//! with the reference state of the map (default ISO 2533 sea level,
//! 288.15 K and 101325 Pa).  Map axes carry the NPSS / NASA T-MATS scalers
//! (Chapman et al., *T-MATS User's Guide*, NASA/TM-2014-216638):
//! `N_c = s_N·N_map`, `W_c = s_W·W_map`, `PR = 1 + s_PR·(PR_map − 1)`,
//! `η = s_η·η_map`.
//!
//! # Interpolation
//!
//! Along each speed line the map is interpolated by monotone piecewise-cubic
//! Hermite interpolation (PCHIP: Fritsch & Carlson, SIAM J. Numer. Anal.
//! 17(2):238–246, 1980, doi:10.1137/0717021, with the weighted harmonic
//! mean slopes of Fritsch & Butland, SIAM J. Sci. Stat. Comput.
//! 5(2):300–304, 1984, doi:10.1137/0905021, and the shape-preserving end
//! slopes of Moler, *Numerical Computing with MATLAB*, SIAM 2004, §3.4), and
//! across speed lines by the same interpolant at fixed β.  The tensor product
//! is C¹ in both coordinates, so the Newton residual has a continuous
//! Jacobian everywhere inside the map, and it reproduces every map point.
//!
//! # Flow closures
//!
//! Both machines close their momentum row as a mass-flow law ṁ(p_in, T_in,
//! PR, N), the form of the published maps (corrected flow at given pressure
//! ratio and speed):
//!
//! * compressor: β from `PR_map(N_map, β) = PR_map`, then
//!   `ṁ = W_c(N_map, β) δ/√θ`.  The β-line form stays single-valued on the
//!   vertical (choked) part of a speed line and on the flat part near surge;
//! * turbine map: `ṁ = W_c(N_map, PR_map) δ/√θ`;
//! * Stodola ellipse (Stodola, *Steam and Gas Turbines*, McGraw-Hill 1927;
//!   Cooke, J. Eng. Gas Turbines Power 107(3):596–606, 1985,
//!   doi:10.1115/1.3239778):
//!   `ṁ √T_in / p_in = K √(1 − (p_out/p_in)²)`, K from one design point;
//! * choked nozzle: the ideal-rocket mass flow of the stator throat
//!   ([`Nozzle`], area ratio 1; Sutton & Biblarz, *Rocket Propulsion
//!   Elements*, 9th ed., Wiley 2017, ch. 3 and §10.6).
//!
//! # Work and torque
//!
//! The isentropic enthalpy change Δh_s between p_in and p_out at the inlet
//! entropy comes from the ideal-gas isentrope `cp T_in (PR^((γ−1)/γ) − 1)`
//! or from the HEOS (p, s) flash; the shaft power is `ṁ η Δh_s` (turbine) or
//! `ṁ Δh_s/η` (compressor) and the torque is power over ω.
//!
//! Without a map a turbine may take its efficiency from the blade-to-spouting
//! velocity ratio ν = U/c₀, c₀ = √(2Δh_s), U = ω D/2.  The Euler work of an
//! impulse stage with symmetric blading gives a parabola in ν with zero
//! efficiency at rest and at twice the optimum (Dixon & Hall 2014, §4.5;
//! Sutton & Biblarz 2017, §10.6):
//!
//! `η = η_peak (ν/ν_opt)(2 − ν/ν_opt)`,
//!
//! so the torque `τ = ṁ η_peak Δh_s (2 − ν/ν_opt) D/(2 c₀ ν_opt)` is finite at
//! ω = 0 (the stall torque a turbine needs to start a shaft).
//!
//! # Outside the map
//!
//! β beyond the map continues each speed line linearly (flags: surge below
//! the first β line, choke above the last); efficiency holds its end value.
//! Above the top speed line the top line applies (flag).  Below the lowest
//! speed line a compressor follows the affinity laws of the lowest line
//! (W_c ∝ N, PR − 1 ∝ N², η held; the incompressible similarity relations,
//! Dixon & Hall 2014, §2.4) and a turbine keeps the lowest line's flow and
//! torque, so its power falls linearly to zero with speed.  A turbine map
//! below its first pressure-ratio column follows the Stodola ellipse through
//! that column to zero flow at PR = 1.

// `!(x > 0.0)` is deliberate: unlike `x <= 0.0` it is also true for NaN.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use std::any::Any;
use std::f64::consts::PI;

use super::nozzle::IdealChamber;
use super::{BranchComponent, ComponentResult, DropContext, Nozzle};
use crate::dual::Dual;
use crate::fluids::{FluidModel, FluidResult};
use crate::scalar::Scalar;
use crate::schema::{CompressorMap, TurbineMap};

/// ISO 2533 standard sea-level temperature \[K\].
pub const ISA_TEMPERATURE: f64 = 288.15;
/// ISO 2533 standard sea-level pressure \[Pa\].
pub const ISA_PRESSURE: f64 = 101_325.0;

/// rpm → rad/s.
pub const RPM_TO_RAD_S: f64 = PI / 30.0;

/// Iteration cap of the β root (Illinois regula falsi; converges in well
/// under 30 steps on a monotone speed line).
const BETA_MAX_ITER: usize = 100;

/// Bracket expansions of the β root beyond the map (each adds one map width).
const BETA_MAX_EXPAND: usize = 60;

// ---------------------------------------------------------------------------
// PCHIP
// ---------------------------------------------------------------------------

/// What a 1-D interpolant does outside its knots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extend {
    /// Continue along the end tangent.
    Linear,
    /// Hold the end value.
    Hold,
}

/// Fritsch–Butland / Moler PCHIP slopes of `ys` on `xs`.
fn pchip_slopes<S: Scalar>(xs: &[f64], ys: &[S]) -> Vec<S> {
    let n = xs.len();
    let zero = S::constant(0.0);
    if n < 2 {
        return vec![zero; n];
    }
    let h: Vec<f64> = xs.windows(2).map(|w| w[1] - w[0]).collect();
    let del: Vec<S> = (0..n - 1).map(|k| (ys[k + 1] - ys[k]) / h[k]).collect();
    let mut d = vec![zero; n];
    if n == 2 {
        d[0] = del[0];
        d[1] = del[0];
        return d;
    }
    for k in 1..n - 1 {
        let (a, b) = (del[k - 1], del[k]);
        if a.value() * b.value() > 0.0 {
            let w1 = 2.0 * h[k] + h[k - 1];
            let w2 = h[k] + 2.0 * h[k - 1];
            d[k] = S::constant(w1 + w2) / (a.rdiv(w1) + b.rdiv(w2));
        }
    }
    let end = |h0: f64, h1: f64, d0: S, d1: S| -> S {
        let s = (d0 * (2.0 * h0 + h1) - d1 * h0) / (h0 + h1);
        if s.value() * d0.value() <= 0.0 {
            S::constant(0.0)
        } else if d0.value() * d1.value() <= 0.0 && s.value().abs() > (3.0 * d0.value()).abs() {
            d0 * 3.0
        } else {
            s
        }
    };
    d[0] = end(h[0], h[1], del[0], del[1]);
    d[n - 1] = end(h[n - 2], h[n - 3], del[n - 2], del[n - 3]);
    d
}

/// PCHIP interpolant of `(xs, ys)` at `x`; `xs` strictly increasing.
pub fn pchip<S: Scalar>(xs: &[f64], ys: &[S], x: S, extend: Extend) -> S {
    let n = xs.len();
    if n == 0 {
        return S::constant(0.0);
    }
    if n == 1 {
        return ys[0];
    }
    let d = pchip_slopes(xs, ys);
    let xv = x.value();
    if xv <= xs[0] {
        return match extend {
            Extend::Hold => ys[0],
            Extend::Linear => ys[0] + d[0] * (x - xs[0]),
        };
    }
    if xv >= xs[n - 1] {
        return match extend {
            Extend::Hold => ys[n - 1],
            Extend::Linear => ys[n - 1] + d[n - 1] * (x - xs[n - 1]),
        };
    }
    let mut k = 0;
    while k + 2 < n && xv >= xs[k + 1] {
        k += 1;
    }
    let h = xs[k + 1] - xs[k];
    let t = (x - xs[k]) / h;
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = t3 * 2.0 - t2 * 3.0 + 1.0;
    let h10 = t3 - t2 * 2.0 + t;
    let h01 = t2 * 3.0 - t3 * 2.0;
    let h11 = t3 - t2;
    ys[k] * h00 + d[k] * h10 * h + ys[k + 1] * h01 + d[k + 1] * h11 * h
}

/// A table `[speed][column]` on a (speed, column) grid, interpolated by
/// tensor-product PCHIP: along the column axis on each speed line, then
/// across speed lines.  `speed` is clamped to the grid.
pub fn grid_eval<S: Scalar>(
    speeds: &[f64],
    cols: &[f64],
    table: &[Vec<f64>],
    speed: S,
    col: S,
    extend: Extend,
) -> S {
    let per_line: Vec<S> = table
        .iter()
        .map(|row| {
            let ys: Vec<S> = row.iter().map(|&v| S::constant(v)).collect();
            pchip(cols, &ys, col, extend)
        })
        .collect();
    pchip(speeds, &per_line, speed, Extend::Hold)
}

// ---------------------------------------------------------------------------
// Map scaling and flags
// ---------------------------------------------------------------------------

/// Map scalers and reference state, resolved to numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapScaling {
    pub speed: f64,
    pub flow: f64,
    pub pressure_ratio: f64,
    pub efficiency: f64,
    pub t_ref: f64,
    pub p_ref: f64,
}

impl MapScaling {
    /// The scalers and reference state of a turbine map.
    pub fn of_turbine_map(m: &TurbineMap) -> Self {
        scaling_of(
            m.speed_scale,
            m.flow_scale,
            m.pressure_ratio_scale,
            m.efficiency_scale,
            m.reference_temperature,
            m.reference_pressure,
        )
    }
}

/// Where an operating point lies relative to its map.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MapFlags {
    /// Left of the surge line (compressor, β below the first column).
    pub surge: bool,
    /// Beyond the choke end of the speed line (compressor β above the last
    /// column; nozzle-flow turbine at or above the critical pressure ratio).
    pub choke: bool,
    /// Corrected speed below the lowest speed line.
    pub below_speed: bool,
    /// Corrected speed above the highest speed line.
    pub above_speed: bool,
    /// Turbine pressure ratio outside the map columns.
    pub outside_pressure_ratio: bool,
}

/// Corrected flow and speed and the map state of one operating point.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MapPoint {
    /// Corrected flow ṁ√θ/δ \[kg/s\].
    pub corrected_flow: f64,
    /// Corrected speed N/√θ \[rpm\].
    pub corrected_speed: f64,
    /// Constant-speed surge margin `(PR_surge − PR)/PR` (compressor maps).
    pub surge_margin: Option<f64>,
    pub flags: MapFlags,
}

/// Inlet total state of a machine.
#[derive(Debug, Clone, Copy)]
pub struct MachineInlet<S> {
    /// Total pressure \[Pa\].
    pub p: S,
    /// Total temperature \[K\].
    pub t: S,
}

/// `(θ, δ)` of an inlet.
fn theta_delta<S: Scalar>(inlet: &MachineInlet<S>, s: &MapScaling) -> (S, S) {
    (inlet.t / s.t_ref, inlet.p / s.p_ref)
}

/// Ideal-gas isentropic enthalpy change from `p_in` to `p_out` at inlet
/// temperature `t_in`: `cp T_in ((p_out/p_in)^((γ−1)/γ) − 1)` \[J/kg\];
/// negative for an expansion.
pub fn ideal_isentropic_dh<S: Scalar>(cp: S, gamma: f64, t_in: S, p_in: S, p_out: S) -> S {
    let k = (gamma - 1.0) / gamma;
    cp * t_in * ((p_out / p_in).powc(k) - 1.0)
}

/// Real-fluid isentropic enthalpy change `h(p_out, s_in) − h_in` \[J/kg\].
pub fn real_isentropic_dh(
    fluid: &dyn FluidModel,
    p_in: f64,
    h_in: f64,
    p_out: f64,
) -> FluidResult<f64> {
    let ise = super::isentrope::Isentrope::new(fluid, p_in, h_in)?;
    Ok(ise.state(p_out)?.h - h_in)
}

/// [`real_isentropic_dh`] (the same value) with its partials
/// `(∂/∂p_in, ∂/∂h_in, ∂/∂p_out)`: `(T_out ∂s/∂p_in, T_out ∂s/∂h_in − 1,
/// 1/ρ_out)` by `T ds = dh − dp/ρ` at both ends.
pub fn real_isentropic_dh_with_partials(
    fluid: &dyn FluidModel,
    p_in: f64,
    h_in: f64,
    p_out: f64,
) -> FluidResult<(f64, [f64; 3])> {
    let ise = super::isentrope::Isentrope::new(fluid, p_in, h_in)?;
    let out = ise.state(p_out)?;
    let [a, b, c] = ise.enthalpy_partials(&out)?;
    Ok((out.h - h_in, [a, b - 1.0, c]))
}

// ---------------------------------------------------------------------------
// Compressor
// ---------------------------------------------------------------------------

/// A compressor on a β-line map.
#[derive(Debug, Clone, PartialEq)]
pub struct Compressor {
    pub map: CompressorMap,
    pub scaling: MapScaling,
    /// Shaft speed \[rpm\].
    pub speed: f64,
}

fn scaling_of(
    speed: Option<f64>,
    flow: Option<f64>,
    pr: Option<f64>,
    eff: Option<f64>,
    t_ref: Option<f64>,
    p_ref: Option<f64>,
) -> MapScaling {
    MapScaling {
        speed: speed.unwrap_or(1.0),
        flow: flow.unwrap_or(1.0),
        pressure_ratio: pr.unwrap_or(1.0),
        efficiency: eff.unwrap_or(1.0),
        t_ref: t_ref.unwrap_or(ISA_TEMPERATURE),
        p_ref: p_ref.unwrap_or(ISA_PRESSURE),
    }
}

/// The map coordinates of an operating point: the speed line used, the
/// affinity factor below the map and the flags.
struct SpeedFrame<S> {
    /// Map speed clamped to the map.
    n_map: S,
    /// N_map / N_lowest below the map, else 1.
    ratio: S,
    below: bool,
    above: bool,
}

fn speed_frame<S: Scalar>(speeds: &[f64], n_map: S) -> SpeedFrame<S> {
    let lo = speeds[0];
    let hi = speeds[speeds.len() - 1];
    if n_map.value() < lo {
        SpeedFrame {
            n_map: S::constant(lo),
            ratio: n_map / lo,
            below: true,
            above: false,
        }
    } else if n_map.value() > hi {
        SpeedFrame {
            n_map: S::constant(hi),
            ratio: S::constant(1.0),
            below: false,
            above: true,
        }
    } else {
        SpeedFrame {
            n_map,
            ratio: S::constant(1.0),
            below: false,
            above: false,
        }
    }
}

/// The β on the compressor map where the pressure ratio is `pr_map` at map
/// speed `n_map`, with exact first derivatives (one Newton step of the
/// implicit function `PR_map(N, β) = PR_target` in the evaluation scalar).
fn compressor_beta<S: Scalar>(map: &CompressorMap, n_map: S, pr_map: S) -> S {
    let target = pr_map.value();
    let n0 = n_map.value();
    let f = |b: f64| {
        grid_eval(
            &map.speeds,
            &map.betas,
            &map.pressure_ratio,
            n0,
            b,
            Extend::Linear,
        ) - target
    };
    let b_first = map.betas[0];
    let b_last = map.betas[map.betas.len() - 1];
    let span = b_last - b_first;
    let (mut lo, mut hi) = (b_first, b_last);
    let (mut f_lo, mut f_hi) = (f(lo), f(hi));
    // PR falls along β: f(lo) ≥ 0 ≥ f(hi) brackets the root.
    let mut k = 0;
    while f_lo < 0.0 && k < BETA_MAX_EXPAND {
        hi = lo;
        f_hi = f_lo;
        lo -= span;
        f_lo = f(lo);
        k += 1;
    }
    k = 0;
    while f_hi > 0.0 && k < BETA_MAX_EXPAND {
        lo = hi;
        f_lo = f_hi;
        hi += span;
        f_hi = f(hi);
        k += 1;
    }
    let beta0 = if f_lo < 0.0 {
        lo
    } else if f_hi > 0.0 {
        hi
    } else {
        // Illinois regula falsi.
        let mut side = 0i8;
        let mut b = 0.5 * (lo + hi);
        for _ in 0..BETA_MAX_ITER {
            if f_lo == f_hi {
                break;
            }
            b = (lo * f_hi - hi * f_lo) / (f_hi - f_lo);
            let fb = f(b);
            if fb == 0.0 || (hi - lo).abs() <= 1e-13 * span {
                break;
            }
            if (fb > 0.0) == (f_lo > 0.0) {
                lo = b;
                f_lo = fb;
                if side == -1 {
                    f_hi *= 0.5;
                }
                side = -1;
            } else {
                hi = b;
                f_hi = fb;
                if side == 1 {
                    f_lo *= 0.5;
                }
                side = 1;
            }
        }
        b
    };
    let slope = grid_eval(
        &map.speeds,
        &map.betas,
        &map.pressure_ratio,
        Dual::from(n0),
        crate::dual::variable(beta0),
        Extend::Linear,
    )
    .d;
    if !(slope.abs() > 0.0) {
        return S::constant(beta0);
    }
    let pr_at = grid_eval(
        &map.speeds,
        &map.betas,
        &map.pressure_ratio,
        n_map,
        S::constant(beta0),
        Extend::Linear,
    );
    (pr_map - pr_at) / slope + beta0
}

/// A compressor operating point in the evaluation scalar.
#[derive(Debug, Clone, Copy)]
pub struct CompressorPoint<S> {
    /// Mass flow \[kg/s\].
    pub mdot: S,
    /// Isentropic efficiency.
    pub efficiency: S,
    pub map: MapPoint,
}

impl Compressor {
    pub fn new(map: CompressorMap, speed: f64) -> Self {
        let scaling = scaling_of(
            map.speed_scale,
            map.flow_scale,
            map.pressure_ratio_scale,
            map.efficiency_scale,
            map.reference_temperature,
            map.reference_pressure,
        );
        Self {
            map,
            scaling,
            speed,
        }
    }

    pub fn set_speed(&mut self, n: f64) {
        self.speed = n;
    }

    /// The operating point at `inlet` delivering into `p_out`.
    pub fn operating_point<S: Scalar>(
        &self,
        inlet: &MachineInlet<S>,
        p_out: S,
    ) -> CompressorPoint<S> {
        let s = &self.scaling;
        let map = &self.map;
        let (theta, delta) = theta_delta(inlet, s);
        let sqrt_theta = theta.sqrt();
        let n_corr = sqrt_theta.rdiv(self.speed);
        let n_map = n_corr / s.speed;
        let pr_map = (p_out / inlet.p - 1.0) / s.pressure_ratio + 1.0;
        let frame = speed_frame(&map.speeds, n_map);
        if !(self.speed > 0.0) {
            return CompressorPoint {
                mdot: S::constant(0.0),
                efficiency: S::constant(
                    grid_eval(
                        &map.speeds,
                        &map.betas,
                        &map.efficiency,
                        map.speeds[0],
                        map.betas[0],
                        Extend::Hold,
                    ) * s.efficiency,
                ),
                map: MapPoint {
                    corrected_speed: 0.0,
                    flags: MapFlags {
                        below_speed: true,
                        ..MapFlags::default()
                    },
                    ..MapPoint::default()
                },
            };
        }
        // Below the lowest line: PR − 1 ∝ N², W_c ∝ N on the lowest line.
        let pr_line = if frame.below {
            (pr_map - 1.0) / frame.ratio.sqr() + 1.0
        } else {
            pr_map
        };
        let beta = compressor_beta(map, frame.n_map, pr_line);
        let w_line = grid_eval(
            &map.speeds,
            &map.betas,
            &map.flow,
            frame.n_map,
            beta,
            Extend::Linear,
        );
        let w_line = w_line.js_max(S::constant(0.0));
        let w_map = if frame.below {
            w_line * frame.ratio
        } else {
            w_line
        };
        let eta = grid_eval(
            &map.speeds,
            &map.betas,
            &map.efficiency,
            frame.n_map,
            beta,
            Extend::Hold,
        ) * s.efficiency;
        let w_c = w_map * s.flow;
        let mdot = w_c * delta / sqrt_theta;
        let b0 = map.betas[0];
        let pr_surge_line = grid_eval(
            &map.speeds,
            &map.betas,
            &map.pressure_ratio,
            frame.n_map.value(),
            b0,
            Extend::Linear,
        );
        let pr_surge_map = if frame.below {
            (pr_surge_line - 1.0) * frame.ratio.value() * frame.ratio.value() + 1.0
        } else {
            pr_surge_line
        };
        let pr_surge = 1.0 + s.pressure_ratio * (pr_surge_map - 1.0);
        let pr = (p_out / inlet.p).value();
        CompressorPoint {
            mdot,
            efficiency: eta,
            map: MapPoint {
                corrected_flow: w_c.value(),
                corrected_speed: n_corr.value(),
                surge_margin: Some((pr_surge - pr) / pr),
                flags: MapFlags {
                    surge: beta.value() < b0,
                    choke: beta.value() > map.betas[map.betas.len() - 1],
                    below_speed: frame.below,
                    above_speed: frame.above,
                    outside_pressure_ratio: false,
                },
            },
        }
    }
}

impl BranchComponent for Compressor {
    fn type_name(&self) -> &'static str {
        "compressor"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    /// The momentum row is the map's mass-flow closure in the solver
    /// kernel; this value is never used.
    fn pressure_drop(
        &self,
        _mdot: f64,
        _rho: f64,
        _mu: f64,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        Ok(0.0)
    }
}

// ---------------------------------------------------------------------------
// Turbine
// ---------------------------------------------------------------------------

/// How a turbine's mass flow follows from its pressure ratio.
#[derive(Debug, Clone, PartialEq)]
pub enum TurbineFlow {
    Map(Box<TurbineMap>, MapScaling),
    /// Stodola ellipse: `ṁ √T_in/p_in = k √(1 − (p_out/p_in)²)`, k in
    /// kg·√K/(s·Pa).
    Ellipse {
        k: f64,
    },
    /// Choked-nozzle flow through the stator throat.
    Nozzle(Nozzle),
}

/// The velocity-ratio efficiency law of a turbine without a map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VelocityRatioLaw {
    /// Mean blade diameter \[m\].
    pub mean_diameter: f64,
    /// ν at peak efficiency.
    pub optimum: f64,
}

/// A turbine.
#[derive(Debug, Clone, PartialEq)]
pub struct Turbine {
    pub flow: TurbineFlow,
    /// Fixed (or peak) isentropic efficiency without a map.
    pub efficiency: f64,
    pub velocity_ratio: Option<VelocityRatioLaw>,
    /// Shaft speed \[rpm\].
    pub speed: f64,
}

/// A turbine operating point in the evaluation scalar.
#[derive(Debug, Clone, Copy)]
pub struct TurbinePoint<S> {
    /// Mass flow \[kg/s\] from the high-pressure side (≥ 0).
    pub mdot: S,
    /// Effective isentropic efficiency (power over ṁ Δh_s).
    pub efficiency: S,
    /// Below the lowest map speed: the efficiency on the lowest line and that
    /// line's mechanical speed \[rad/s\], which set the torque.
    pub line_efficiency: f64,
    pub line_omega: f64,
    pub map: MapPoint,
}

impl Turbine {
    /// Ellipse constant k from a design point (ṁ_d, p_d, T_d, PR_d).
    pub fn ellipse_constant(mdot: f64, p_in: f64, t_in: f64, pr: f64) -> f64 {
        mdot * t_in.sqrt() / (p_in * (1.0 - 1.0 / (pr * pr)).sqrt())
    }

    pub fn set_speed(&mut self, n: f64) {
        self.speed = n;
    }

    /// Mass flow and efficiency at `inlet` (the high-pressure side) expanding
    /// to `p_out`.  `dh_s` is the isentropic enthalpy drop (≥ 0) \[J/kg\],
    /// used by the velocity-ratio law; `gas` the ideal-gas (γ, R) for the
    /// nozzle flow.  Real-fluid nozzle flow is [`Turbine::real_nozzle_flow`].
    pub fn operating_point<S: Scalar>(
        &self,
        inlet: &MachineInlet<S>,
        p_out: S,
        dh_s: S,
        gas: Option<(f64, f64)>,
    ) -> TurbinePoint<S> {
        let pr = inlet.p / p_out;
        let mut point = MapPoint::default();
        let (mut line_efficiency, mut line_omega) = (0.0, 0.0);
        let zero = S::constant(0.0);
        let (mdot, eta) = match &self.flow {
            TurbineFlow::Map(map, s) => {
                let (theta, delta) = theta_delta(inlet, s);
                let sqrt_theta = theta.sqrt();
                let n_corr = sqrt_theta.rdiv(self.speed);
                let frame = speed_frame(&map.speeds, n_corr / s.speed);
                let pr_map = (pr - 1.0) / s.pressure_ratio + 1.0;
                let first = map.pressure_ratios[0];
                let last = map.pressure_ratios[map.pressure_ratios.len() - 1];
                let col = |table: &[Vec<f64>], at: S, extend: Extend| {
                    grid_eval(
                        &map.speeds,
                        &map.pressure_ratios,
                        table,
                        frame.n_map,
                        at,
                        extend,
                    )
                };
                let (w_map, eta_map) = if !(pr_map.value() > 1.0) {
                    (zero, col(&map.efficiency, S::constant(first), Extend::Hold))
                } else if pr_map.value() < first {
                    let w1 = col(&map.flow, S::constant(first), Extend::Hold);
                    let e = (pr_map.sqr().recip().rsub(1.0) / (1.0 - 1.0 / (first * first))).sqrt();
                    (
                        w1 * e,
                        col(&map.efficiency, S::constant(first), Extend::Hold),
                    )
                } else {
                    (
                        col(&map.flow, pr_map, Extend::Linear),
                        col(&map.efficiency, pr_map, Extend::Hold),
                    )
                };
                let w_c = w_map * s.flow;
                point = MapPoint {
                    corrected_flow: w_c.value(),
                    corrected_speed: n_corr.value(),
                    surge_margin: None,
                    flags: MapFlags {
                        below_speed: frame.below,
                        above_speed: frame.above,
                        outside_pressure_ratio: pr_map.value() < first || pr_map.value() > last,
                        ..MapFlags::default()
                    },
                };
                let eta = eta_map * s.efficiency;
                if frame.below {
                    line_efficiency = eta.value();
                    line_omega = map.speeds[0] * s.speed * sqrt_theta.value() * RPM_TO_RAD_S;
                }
                let eta = if frame.below { eta * frame.ratio } else { eta };
                (w_c * delta / sqrt_theta, eta)
            }
            TurbineFlow::Ellipse { k } => {
                let m = if pr.value() > 1.0 {
                    inlet.p * *k * pr.sqr().recip().rsub(1.0).sqrt() / inlet.t.sqrt()
                } else {
                    zero
                };
                (m, self.law_efficiency(dh_s))
            }
            TurbineFlow::Nozzle(nz) => {
                let m = match gas {
                    Some((gamma, r)) => {
                        let t_ref = inlet.t.value();
                        let c = IdealChamber {
                            t0: t_ref,
                            gamma,
                            r,
                        };
                        point.flags.choke =
                            1.0 / pr.value() <= Nozzle::critical_pressure_ratio(gamma);
                        nz.ideal_mass_flow(&c, inlet.p, p_out) * (inlet.t.rdiv(t_ref)).sqrt()
                    }
                    None => zero,
                };
                (m, self.law_efficiency(dh_s))
            }
        };
        if !matches!(self.flow, TurbineFlow::Map(..)) {
            // Corrected to the ISO sea-level state, for reporting.
            let theta = inlet.t.value() / ISA_TEMPERATURE;
            let delta = inlet.p.value() / ISA_PRESSURE;
            point.corrected_flow = mdot.value() * theta.sqrt() / delta;
            point.corrected_speed = self.speed / theta.sqrt();
        }
        TurbinePoint {
            mdot,
            efficiency: eta,
            line_efficiency,
            line_omega,
            map: point,
        }
    }

    /// Real-fluid nozzle mass flow \[kg/s\] from `(p_in, h_in)` into `p_out`.
    pub fn real_nozzle_flow(
        &self,
        fluid: &dyn FluidModel,
        p_in: f64,
        h_in: f64,
        p_out: f64,
    ) -> FluidResult<f64> {
        match &self.flow {
            TurbineFlow::Nozzle(nz) => nz.real_mass_flow(fluid, p_in, h_in, p_out),
            _ => Ok(0.0),
        }
    }

    /// [`real_nozzle_flow`](Self::real_nozzle_flow) with its partials
    /// `(∂/∂p_in, ∂/∂h_in, ∂/∂p_out)`.
    pub fn real_nozzle_flow_with_partials(
        &self,
        fluid: &dyn FluidModel,
        p_in: f64,
        h_in: f64,
        p_out: f64,
    ) -> FluidResult<(f64, [f64; 3])> {
        match &self.flow {
            TurbineFlow::Nozzle(nz) => nz.real_mass_flow_with_partials(fluid, p_in, h_in, p_out),
            _ => Ok((0.0, [0.0; 3])),
        }
    }

    /// Spouting velocity c₀ = √(2 Δh_s) \[m/s\].
    fn spouting<S: Scalar>(dh_s: S) -> S {
        (dh_s * 2.0).js_max(S::constant(0.0)).sqrt()
    }

    /// Efficiency without a map: fixed, or the velocity-ratio parabola.
    fn law_efficiency<S: Scalar>(&self, dh_s: S) -> S {
        let Some(law) = self.velocity_ratio else {
            return S::constant(self.efficiency);
        };
        let c0 = Self::spouting(dh_s);
        if !(c0.value() > 0.0) {
            return S::constant(0.0);
        }
        let u = self.speed * RPM_TO_RAD_S * law.mean_diameter * 0.5;
        let x = c0.rdiv(u) / law.optimum;
        let eta = x * x.rsub(2.0) * self.efficiency;
        eta.js_max(S::constant(0.0))
    }

    /// Shaft torque \[N·m\] at mass flow `mdot`, isentropic drop `dh_s` (≥ 0)
    /// and the evaluated point.  Finite at ω = 0 for the velocity-ratio law
    /// and below the lowest map speed.
    pub fn torque(&self, mdot: f64, dh_s: f64, point: &TurbinePoint<f64>) -> f64 {
        if !(mdot > 0.0) || !(dh_s > 0.0) {
            return 0.0;
        }
        if point.map.flags.below_speed && point.line_omega > 0.0 {
            return point.line_efficiency * mdot * dh_s / point.line_omega;
        }
        let omega = self.speed * RPM_TO_RAD_S;
        match (&self.flow, self.velocity_ratio) {
            (TurbineFlow::Map(..), _) | (_, None) => {
                if omega > 0.0 {
                    point.efficiency * mdot * dh_s / omega
                } else {
                    0.0
                }
            }
            (_, Some(law)) => {
                let c0 = (2.0 * dh_s).sqrt();
                let x = omega * law.mean_diameter * 0.5 / c0 / law.optimum;
                if x >= 2.0 {
                    return 0.0;
                }
                mdot * self.efficiency * dh_s * (2.0 - x) * law.mean_diameter
                    / (2.0 * c0 * law.optimum)
            }
        }
    }
}

impl BranchComponent for Turbine {
    fn type_name(&self) -> &'static str {
        "turbine"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    /// The momentum row is the turbine's mass-flow closure in the solver
    /// kernel; this value is never used.
    fn pressure_drop(
        &self,
        _mdot: f64,
        _rho: f64,
        _mu: f64,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        Ok(0.0)
    }
}
