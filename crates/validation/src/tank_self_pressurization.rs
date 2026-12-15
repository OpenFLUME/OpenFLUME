//! Self-pressurization of a closed liquid-hydrogen tank under a uniform wall
//! heat flux — Hasan, Lin & Van Dresar, NASA TM-103804 (1991), Table 1 —
//! against OpenFLUME's lumped real-fluid tank.
//!
//! The test article was the 4.89 m³ K-Site flightweight tank: an oblate
//! spheroid of 2.2 m major diameter and axis ratio 1.2, 83–84 % full of
//! liquid hydrogen, heated at 0.35, 2.0 and 3.5 W/m² in normal gravity.
//! Table 1 gives, for each heat flux, the quasi-steady measured pressure rise
//! rate over a stated pressure range (from steady-boil-off and from
//! isothermal initial conditions) and the rise rate of the paper's
//! homogeneous (thermal-equilibrium) model.
//!
//! OpenFLUME model: one internal node holding the whole tank volume, initial
//! state saturated at the lower end of the pressure range with the liquid
//! occupying 83.5 % of the volume, heat input q·S, and a closed valve to a
//! boundary node (a network needs one boundary).  A single lumped node is a
//! homogeneous equilibrium tank, so OpenFLUME represents the homogeneous
//! model of the paper and not the thermally stratified tank of the test.
//! The wall area S is that of the stated spheroid (a = 1.1 m, c = a/1.2),
//! scaled uniformly to the stated volume.  The model rise rate is the
//! pressure change across the stated range divided by the time to traverse
//! it.
//!
//! Analytic reference: a closed rigid tank at fixed mass m and density
//! ρ = m/V obeys m du/dt = Q, so P(t) = P(ρ, u0 + Q t/m) from CoolProp's
//! (ρ, u) flash — the homogeneous model evaluated directly, independent of
//! the network solver.

use openflume_core::math::DetMath;
use openflume_heos::{HeosState, InputPair};
use serde_json::json;

use crate::TransientSolver;
use crate::data::{Cell, hasan1991_pressure_rise};
use crate::error::{Error, Result};
use crate::network::{decode_config, require_valid};
use openflume_core::js_compat::js_max_all;
use openflume_core::schema::{NetworkConfig, TransientResult};

const FLUID: &str = "ParaHydrogen";

/// Stated tank geometry (TM-103804 via the CSV header).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HasanTank {
    pub volume: f64,
    pub major_diameter: f64,
    pub axis_ratio: f64,
    pub liquid_volume_fraction: f64,
}

pub const HASAN_TANK: HasanTank = HasanTank {
    volume: 4.89,
    major_diameter: 2.2,
    axis_ratio: 1.2,
    liquid_volume_fraction: 0.835,
};

/// Oblate-spheroid surface area for semi-axes a ≥ c.
fn spheroid_area(a: f64, c: f64) -> f64 {
    let e = (1.0 - (c * c) / (a * a)).sqrt();
    let pi = std::f64::consts::PI;
    2.0 * pi * a * a + ((pi * c * c) / e) * ((1.0 + e) / (1.0 - e)).dln()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HasanWallArea {
    pub area: f64,
    pub scale: f64,
}

/// Wall area of the stated spheroid scaled to the stated volume \[m²\].
pub fn hasan_wall_area() -> HasanWallArea {
    let a = HASAN_TANK.major_diameter / 2.0;
    let c = a / HASAN_TANK.axis_ratio;
    let v = (4.0 / 3.0) * std::f64::consts::PI * a * a * c;
    let scale = (HASAN_TANK.volume / v).dcbrt();
    HasanWallArea {
        area: spheroid_area(a, c) * scale * scale,
        scale,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HasanCase {
    pub heat_flux: f64,
    pub p_low: f64,
    pub p_high: f64,
    /// Measured rates \[Pa/s\].
    pub measured_steady_boiloff: f64,
    /// Measured isothermal-IC rate \[Pa/s\] (`None` where not reported).
    pub measured_isothermal: Option<f64>,
    /// The paper's homogeneous-model rate \[Pa/s\].
    pub paper_homogeneous: f64,
}

const KPA_PER_HR: f64 = 1000.0 / 3600.0;

pub fn hasan_cases() -> Result<Vec<HasanCase>> {
    let t = hasan1991_pressure_rise();
    t.rows
        .iter()
        .map(|row| {
            let c = |name: &str| -> Result<&Cell> { t.cell(row, name) };
            // `String(c(...)).split("-").map(x => Number(x) * 1000)`.
            let range = c("pressure_range_kPa")?.js_string();
            let mut parts = range.split('-').map(|x| crate::data::js_number(x) * 1000.0);
            let (lo, hi) = (parts.next(), parts.next());
            let (Some(p_low), Some(p_high)) = (lo, hi) else {
                return Err(Error::Data(format!(
                    "{}: unparsable pressure range \"{range}\"",
                    t.file
                )));
            };
            let num = |name: &str| -> Result<f64> { Ok(c(name)?.js_number()) };
            let iso = c("rise_rate_isothermal_IC_kPa_hr")?;
            Ok(HasanCase {
                heat_flux: num("heat_flux_W_m2")?,
                p_low,
                p_high,
                measured_steady_boiloff: num("rise_rate_steady_boiloff_IC_kPa_hr")? * KPA_PER_HR,
                measured_isothermal: match iso {
                    Cell::Num(v) => Some(v * KPA_PER_HR),
                    _ => None,
                },
                paper_homogeneous: num("rise_rate_homogeneous_theory_kPa_hr")? * KPA_PER_HR,
            })
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct InitialState {
    rho: f64,
    quality: f64,
    u: f64,
}

/// Initial saturated state at P with the stated liquid volume fraction.
///
/// This state and [`analytic_homogeneous_rate`] are the case's input and
/// reference: evaluated on HEOS directly whatever backend solves the network
/// (`crate::real_fluid`).
fn initial_state(p: f64) -> Result<InitialState> {
    let mut st = HeosState::by_name(FLUID)?;
    st.update(InputPair::PQ, p, 0.0)?;
    let rf = st.rhomass();
    let uf = st.umass()?;
    st.update(InputPair::PQ, p, 1.0)?;
    let rg = st.rhomass();
    let ug = st.umass()?;
    let phi = HASAN_TANK.liquid_volume_fraction;
    let rho = phi * rf + (1.0 - phi) * rg;
    let quality = ((1.0 - phi) * rg) / rho;
    let u = (phi * rf * uf + (1.0 - phi) * rg * ug) / rho;
    Ok(InitialState { rho, quality, u })
}

/// Analytic homogeneous rate: time to go pLow → pHigh at fixed ρ.
///
/// A closed rigid tank at fixed mass m and density ρ = m/V obeys
/// `m du/dt = Q`, so `P(t) = P(ρ, u0 + Q t/m)` from the (ρ, u) flash — the
/// homogeneous model evaluated directly, independent of the network solver.
pub fn analytic_homogeneous_rate(c: &HasanCase) -> Result<f64> {
    let mut st = HeosState::by_name(FLUID)?;
    let area = hasan_wall_area().area;
    let InitialState { rho, u, .. } = initial_state(c.p_low)?;
    let m = rho * HASAN_TANK.volume;
    let q = c.heat_flux * area;
    let mut p_at = |du: f64| -> Result<f64> {
        st.update(InputPair::DmassUmass, rho, u + du)?;
        Ok(st.p())
    };
    // Bisect the specific-energy rise that reaches pHigh.
    let mut lo = 0.0;
    let mut hi = 1.0;
    while p_at(hi)? < c.p_high {
        hi *= 2.0;
    }
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if p_at(mid)? < c.p_high {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let time = (0.5 * (lo + hi) * m) / q;
    Ok((c.p_high - p_at(0.0)?) / time)
}

/// The self-pressurization network: one internal node holding the whole tank
/// volume, initial state saturated at the lower end of the pressure range with
/// the liquid occupying 83.5 % of the volume, heat input q·S, and a closed
/// valve to a boundary node (a network needs one boundary).  Runs 1.5× the
/// analytic traverse time at 60 steps per traverse.
pub fn hasan_config(c: &HasanCase) -> Result<NetworkConfig> {
    let area = hasan_wall_area().area;
    let quality = initial_state(c.p_low)?.quality;
    let q = c.heat_flux * area;
    let analytic = analytic_homogeneous_rate(c)?;
    let t_traverse = (c.p_high - c.p_low) / analytic;
    let dt = t_traverse / 60.0;
    let cfg = decode_config(
        "Hasan 1991 self-pressurization",
        json!({
            "meta": { "name": "Hasan 1991 self-pressurization", "version": 2 },
            "settings": {
                "mode": "transient", "dt": dt, "endTime": 1.5 * t_traverse, "timeStepping": "fixed",
                "tolerance": 1e-8, "maxIterations": 200,
            },
            "fluid": { "model": "realFluid", "params": { "fluidName": FLUID } },
            "nodes": [
                {
                    "id": "tank", "type": "internal", "x": 0, "y": 0, "pressure": c.p_low,
                    "quality": quality, "volume": HASAN_TANK.volume, "heatInput": q,
                },
                { "id": "vent", "type": "boundary", "x": 100, "y": 0, "pressure": c.p_low, "quality": 1 },
            ],
            "branches": [{
                "id": "v", "from": "tank", "to": "vent",
                "component": { "type": "valve", "area": 1e-4, "cd": 0.6, "position": 0 },
            }],
        }),
    )?;
    require_valid("Hasan 1991 self-pressurization", &cfg)?;
    Ok(cfg)
}

#[derive(Debug, Clone, PartialEq)]
pub struct HasanResult {
    pub case: HasanCase,
    /// OpenFLUME rate over the stated range \[Pa/s\].
    pub model: f64,
    pub analytic: f64,
    pub converged: bool,
    pub steps: usize,
    /// Largest |ṁ| through the closed valve after t = 0 \[kg/s\] (the t = 0
    /// sample is the solver's flow seed, not a solved flow).
    pub valve_leak: f64,
}

/// The model rate is the pressure change across the stated range divided by
/// the time to traverse it.
pub fn hasan_result_from_result(
    c: &HasanCase,
    analytic: f64,
    res: &TransientResult,
) -> Result<HasanResult> {
    let p = &res
        .nodes
        .get("tank")
        .ok_or_else(|| Error::Network("Hasan result has no node tank".into()))?
        .pressure;
    let crossing = |target: f64| -> f64 {
        for k in 1..p.len() {
            if p[k - 1] < target && p[k] >= target {
                let f = (target - p[k - 1]) / (p[k] - p[k - 1]);
                return res.times[k - 1] + f * (res.times[k] - res.times[k - 1]);
            }
        }
        f64::NAN
    };
    let t_high = crossing(c.p_high);
    let valve = res
        .branches
        .get("v")
        .ok_or_else(|| Error::Network("Hasan result has no branch v".into()))?;
    Ok(HasanResult {
        case: *c,
        model: (c.p_high - p[0]) / t_high,
        analytic,
        converged: res.converged,
        steps: res.times.len() - 1,
        valve_leak: js_max_all(valve.mdot.iter().skip(1).map(|m| m.abs())),
    })
}

pub fn solve_hasan(solve: TransientSolver<'_>, c: &HasanCase) -> Result<HasanResult> {
    let analytic = analytic_homogeneous_rate(c)?;
    let cfg = hasan_config(c)?;
    let res = solve(&cfg)?;
    hasan_result_from_result(c, analytic, &res)
}
